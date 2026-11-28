//! Culling a folder (`cull`).

use crate::*;
use schemars::JsonSchema;
use serde::Serialize;

/// `cull --json`: the cull's suggestions in the app's words (Suggested, never "Pick"), beside the
/// marks you set yourself.
#[derive(Serialize, JsonSchema)]
pub struct CullOut {
    /// Every shot (a RAW+JPEG pair is one shot, by its primary file), in time order.
    pub shots: Vec<ShotOut>,
    /// Bursts and brackets, by shot name, with the suggested best.
    pub stacks: Vec<StackOut>,
}

#[derive(Serialize, JsonSchema)]
pub struct ShotOut {
    pub name: String,
    pub path: PathBuf,
    pub verdict: VerdictOut,
    /// Your own flag, stars and label (never set by the cull).
    pub marks: MarksOut,
    /// The measurements behind the verdict (sharpness, exposure, faces…; for tuning, may grow).
    #[schemars(with = "serde_json::Value")]
    pub signals: serde_json::Value,
}

#[derive(Serialize, JsonSchema)]
pub struct VerdictOut {
    /// Suggested: a stack's best or a good single shot. A suggestion, not a pick.
    pub suggested: bool,
    pub blurry: bool,
    pub misfire: bool,
    pub eyes_closed: bool,
    pub soft_face: bool,
    /// 0–1 within its stack/day, for sorting.
    pub score: f32,
    /// Index into `stacks`.
    pub stack: Option<usize>,
    pub reasons: Vec<String>,
}

#[derive(Serialize, JsonSchema, Clone, Default)]
pub struct MarksOut {
    /// "pick", "reject" or null.
    pub flag: Option<String>,
    /// 1–5, or null.
    pub stars: Option<u8>,
    /// Red, Yellow, Green, Blue, Purple or null.
    pub label: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct StackOut {
    /// "burst" or "bracket".
    pub kind: String,
    pub members: Vec<String>,
    pub best: String,
}

/// The user's marks of these files (from their library; none outside one).
struct Marks;
impl Marks {
    fn of(paths: &[PathBuf]) -> Vec<MarksOut> {
        let Some(root) = paths.first().and_then(|p| siftshot::library::root_of(&std::path::absolute(p).unwrap_or(p.clone()))) else {
            return vec![MarksOut::default(); paths.len()];
        };
        let (flags, stars, labels) =
            (siftshot::library::load_flags(&root), siftshot::library::load_ratings(&root), siftshot::library::load_labels(&root));
        paths
            .iter()
            .map(|p| {
                let abs = std::path::absolute(p).unwrap_or(p.clone());
                let rel = abs.strip_prefix(&root).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_default();
                MarksOut { flag: flags.get(&rel).cloned(), stars: stars.get(&rel).copied(), label: labels.get(&rel).cloned() }
            })
            .collect()
    }
}

pub fn run_cull(dir: &std::path::Path, faces: bool) -> Result<()> {
    use siftshot::cull;
    let items = siftshot::browse::day_items(dir);
    let mut groups: std::collections::BTreeMap<String, Vec<&siftshot::media::Item>> = Default::default();
    for i in items.iter().filter(|i| !i.kind.is_video()) {
        groups.entry(i.group.clone()).or_default().push(i);
    }
    let mut shots: Vec<(String, PathBuf)> = groups
        .values()
        .filter_map(|f| cull::primary(f).map(|p| (p.file_stem().unwrap_or_default().to_string_lossy().into_owned(), p)))
        .collect();
    shots.sort_by_key(|(_, p)| siftshot::media::Item::from_path(p).map(|i| i.taken));
    let started = std::time::Instant::now();
    let mut cache = cull::Cache::load();
    let paths: Vec<PathBuf> = shots.iter().map(|(_, p)| p.clone()).collect();
    // Face checks when the face engine is there (macOS: built in; elsewhere the face-models component).
    let engine = if faces { siftshot::faces::Engine::load() } else { None };
    if faces && engine.is_none() {
        eprintln!("Face checks are off: install the face models with `siftshot components --install`.");
    }
    let signals = cull::measure_all_with(&paths, &mut cache, engine.as_ref());
    cache.save();
    let report = cull::analyse(&signals, &cull::Options::default());
    let marks = Marks::of(&paths);
    if out::json() {
        let names = |ix: &[usize]| ix.iter().map(|&i| shots[i].0.clone()).collect::<Vec<_>>();
        let o = CullOut {
            shots: shots
                .iter()
                .zip(&signals)
                .zip(&report.verdicts)
                .zip(&marks)
                .map(|((((name, path), s), v), m)| ShotOut {
                    name: name.clone(),
                    path: path.clone(),
                    verdict: VerdictOut {
                        suggested: v.pick,
                        blurry: v.blurry,
                        misfire: v.misfire,
                        eyes_closed: v.eyes_closed,
                        soft_face: v.soft_face,
                        score: v.score,
                        stack: v.stack,
                        reasons: v.reasons.clone(),
                    },
                    marks: m.clone(),
                    signals: serde_json::to_value(s).unwrap_or_default(),
                })
                .collect(),
            stacks: report
                .stacks
                .iter()
                .map(|st| StackOut {
                    kind: format!("{:?}", st.kind).to_lowercase(),
                    members: names(&st.members),
                    best: shots[st.best].0.clone(),
                })
                .collect(),
        };
        return out::emit("cull", &o);
    }
    let v = &report.verdicts;
    say!(
        "{} shots in {:.1}s: {} stacks ({} bursts, {} brackets), {} suggested, {} picked by you, {} blurry, {} misfires, {} eyes closed, {} soft faces",
        shots.len(),
        started.elapsed().as_secs_f32(),
        report.stacks.len(),
        report.stacks.iter().filter(|s| s.kind == cull::StackKind::Burst).count(),
        report.stacks.iter().filter(|s| s.kind == cull::StackKind::Bracket).count(),
        v.iter().filter(|x| x.pick).count(),
        marks.iter().filter(|m| m.flag.as_deref() == Some("pick")).count(),
        v.iter().filter(|x| x.blurry).count(),
        v.iter().filter(|x| x.misfire).count(),
        v.iter().filter(|x| x.eyes_closed).count(),
        v.iter().filter(|x| x.soft_face).count()
    );
    for st in &report.stacks {
        let names: Vec<String> =
            st.members.iter().map(|&i| if i == st.best { format!("[{}]", shots[i].0) } else { shots[i].0.clone() }).collect();
        say!("  {:?} x{}: {}", st.kind, st.members.len(), names.join(" "));
    }
    for (i, x) in v.iter().enumerate().filter(|(_, x)| x.blurry || x.misfire || x.eyes_closed || x.soft_face) {
        let what = if x.misfire {
            "MISFIRE  "
        } else if x.blurry {
            "blurry   "
        } else if x.eyes_closed {
            "eyes shut"
        } else {
            "soft face"
        };
        say!("  {what} {}: {}", shots[i].0, x.reasons.join("; "));
    }
    Ok(())
}
