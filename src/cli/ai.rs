//! Local AI and your picks (`index`, `picks`).

use crate::*;
use schemars::JsonSchema;
use serde::Serialize;

#[derive(Serialize, JsonSchema, Default)]
pub struct IndexOut {
    pub embedded: usize,
    /// Clips indexed by what's in them this run (frames sampled and embedded; needs ffmpeg).
    pub clips: usize,
    pub backend: String,
    pub seconds: f32,
    /// The taste model, when it was (re)trained this run.
    pub taste: Option<TasteOut>,
    /// --tag: each file's tags with their probability.
    pub tags: Vec<TagsOut>,
}

#[derive(Serialize, JsonSchema)]
pub struct TasteOut {
    pub trained_on: usize,
    pub picks: usize,
    /// With --exports: share of its top suggestions on held-out days that were your picks (and at random).
    pub precision: Option<f32>,
    pub baseline: Option<f32>,
}

#[derive(Serialize, JsonSchema)]
pub struct TagsOut {
    pub file: PathBuf,
    pub tags: Vec<(String, f32)>,
}

pub fn index(library: PathBuf, exports: Option<PathBuf>, limit: Option<usize>, tag: Vec<PathBuf>) -> Result<()> {
    use shotseer::ml;
    if !ml::available() {
        return Err(fail_hint(
            Code::NoModels,
            format!("The local AI models are not installed (looked in {}).", ml::models_dir().display()),
            "shotseer components --install",
        ));
    }
    let t = std::time::Instant::now();
    let (n, backend) = ml::index_library(&library, limit, |d, total| {
        if d % 256 < 16 || d == total {
            out::progress(&format!("  embedded {d}/{total}"));
        }
    })?;
    out::end_progress();
    let secs = t.elapsed().as_secs_f32();
    say!("Embedded {n} shots on {} in {:.0}s ({:.1}/s)", backend.name, secs, n as f32 / secs.max(0.001));
    // G-X5: the library's clips, frame by frame, so search finds them by what's in them.
    let clips = ml::index_clips(
        &library,
        limit,
        || Ok(Box::new(ml::Embedder::load()?)),
        &|| false,
        |d, total| {
            out::progress(&format!("  clips {d}/{total}"));
        },
    )?;
    out::end_progress();
    if clips > 0 {
        say!("Indexed {clips} clips by what's in them");
    }
    let secs = t.elapsed().as_secs_f32();
    let mut o = IndexOut { embedded: n, clips, backend: backend.name.clone(), seconds: secs, ..Default::default() };
    // [stream V: taste retrain] Without --exports: retrain from the export record and flags when they changed.
    if exports.is_none() {
        match ml::retrain_if_stale(&library)? {
            Some(m) => {
                say!(
                    "Taste model retrained: {} shots, {} picks; you keep about {:.0}% of a day.",
                    m.trained_on,
                    m.picks,
                    100.0 * m.keep_share.unwrap_or(ml::DEFAULT_KEEP_SHARE)
                );
                o.taste = Some(TasteOut { trained_on: m.trained_on, picks: m.picks, precision: None, baseline: None });
            }
            None => say!("Taste model up to date (or not enough picks yet)."),
        }
    }
    if let Some(ex) = exports {
        let idx = shotseer::picks::index_originals(&library);
        let picked: std::collections::HashSet<PathBuf> =
            shotseer::picks::match_exports(&ex, &idx).into_iter().filter_map(|p| p.original).collect();
        let (m, prec, base) = ml::train_taste(&library, &picked)?;
        say!(
            "Taste model: {} shots, {} picks. Held-out days: {:.0}% of its top suggestions were your picks (random {:.0}%).",
            m.trained_on,
            m.picks,
            100.0 * prec,
            100.0 * base
        );
        o.taste = Some(TasteOut { trained_on: m.trained_on, picks: m.picks, precision: Some(prec), baseline: Some(base) });
    }
    if !tag.is_empty() {
        let tagger = ml::Tagger::load()?;
        let mut emb = ml::Embedder::load()?;
        for (p, v) in tag.iter().zip(emb.embed(&tag)?) {
            let tags: Vec<(String, f32)> =
                v.map(|v| tagger.describe(&v).into_iter().map(|t| (t.tag.clone(), t.p)).collect()).unwrap_or_default();
            say!("  {}: {}", p.display(), tags.iter().map(|(t, p)| format!("{t} {:.1}%", 100.0 * p)).collect::<Vec<_>>().join(", "));
            o.tags.push(TagsOut { file: p.clone(), tags });
        }
    }
    if out::json() {
        out::emit("index", &o)?;
    }
    Ok(())
}

#[derive(Serialize, JsonSchema)]
pub struct PicksOut {
    pub exports: usize,
    pub traced: usize,
    pub dry_run: bool,
    /// Per shoot (the export folder): exports, traced to an original, and the library days they came from.
    pub shoots: Vec<ShootPicks>,
    /// Where the export record was saved (null on a dry run).
    pub record: Option<PathBuf>,
}

#[derive(Serialize, JsonSchema)]
pub struct ShootPicks {
    pub shoot: String,
    pub exports: usize,
    pub traced: usize,
    pub days: Vec<String>,
}

pub fn picks(library: PathBuf, exports: PathBuf, file: Option<PathBuf>, dry_run: bool) -> Result<()> {
    let t = std::time::Instant::now();
    let idx = shotseer::picks::index_originals(&library);
    say!("Indexed {} originals in {:.0}s", idx.values().map(Vec::len).sum::<usize>(), t.elapsed().as_secs_f32());
    let picks = shotseer::picks::match_exports(&exports, &idx);
    let matched = picks.iter().filter(|p| p.original.is_some()).count();
    say!("{} exports, {} traced to an original ({:.0}%)", picks.len(), matched, 100.0 * matched as f32 / picks.len().max(1) as f32);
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
    if !out::json() {
        for (shoot, (n, m, days)) in &per {
            let d: Vec<_> = days.iter().take(4).cloned().collect();
            println!(
                "  {shoot:50} {m:>4}/{n:<4} {}{}",
                d.join(", "),
                if days.len() > 4 { format!(" +{}", days.len() - 4) } else { String::new() }
            );
        }
    }
    if let Some(j) = file {
        std::fs::write(&j, serde_json::to_string_pretty(&picks)?)?;
    }
    let record = if dry_run {
        say!("Dry run: the export record wasn't saved.");
        None
    } else {
        shotseer::picks::save_record(&library, &picks)?;
        say!("Saved the export record to {}", shotseer::picks::record_path(&library).display());
        Some(shotseer::picks::record_path(&library))
    };
    if out::json() {
        out::emit(
            "picks",
            &PicksOut {
                exports: picks.len(),
                traced: matched,
                dry_run,
                shoots: per
                    .into_iter()
                    .map(|(shoot, (n, m, days))| ShootPicks { shoot, exports: n, traced: m, days: days.into_iter().collect() })
                    .collect(),
                record,
            },
        )?;
    }
    Ok(())
}
