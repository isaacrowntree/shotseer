//! Taste: a logistic model trained on your own picks, retrained by itself when your picks
//! change ([`retrain_if_stale`]), and how many shots of a day you usually keep ([`keep_share`]).

use super::*;

// ---------- taste: a logistic model trained on your own picks ----------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Taste {
    pub w: Vec<f32>,
    pub b: f32,
    pub trained_on: usize,
    pub picks: usize,
    /// The share of a culled day you usually keep (median over days), when enough days say so.
    #[serde(default)]
    pub keep_share: Option<f32>,
    /// What the model was trained from ([`inputs_fingerprint`]): another value retrains it.
    #[serde(default)]
    pub inputs: String,
    /// stream E (E-A5, `profile`): learn from this library's picks (off: an imported or shared
    /// profile stays as it is).
    #[serde(default = "learn_on")]
    pub learn: bool,
    /// Learn only from flags set since this time (unix ms): a reset forgets what came before.
    #[serde(default)]
    pub since_ms: Option<i64>,
    /// Where the profile came from when it wasn't learned here ("imported from anna.shotseer-profile").
    #[serde(default)]
    pub from: Option<String>,
}

fn learn_on() -> bool {
    true
}

impl Taste {
    /// Fit on (embedding, picked) with class balancing and L2, by plain gradient descent.
    pub fn train(x: &[Vec<f32>], y: &[bool]) -> Taste {
        let n = x.len().max(1) as f32;
        let pos = y.iter().filter(|v| **v).count().max(1) as f32;
        let (wp, wn) = (0.5 * n / pos, 0.5 * n / (n - pos).max(1.0));
        let mut w = vec![0f32; DIM];
        let mut b = 0f32;
        let (lr, l2) = (0.5f32, 1e-3f32);
        for _ in 0..300 {
            let mut gw = vec![0f32; DIM];
            let mut gb = 0f32;
            for (xi, &yi) in x.iter().zip(y) {
                let z: f32 = xi.iter().zip(&w).map(|(a, b)| a * b).sum::<f32>() + b;
                let p = 1.0 / (1.0 + (-z).exp());
                let g = (p - yi as u8 as f32) * if yi { wp } else { wn };
                for (gwj, xij) in gw.iter_mut().zip(xi) {
                    *gwj += g * xij;
                }
                gb += g;
            }
            for (wj, gj) in w.iter_mut().zip(&gw) {
                *wj -= lr * (gj / n + l2 * *wj);
            }
            b -= lr * gb / n;
        }
        Taste {
            w,
            b,
            trained_on: x.len(),
            picks: y.iter().filter(|v| **v).count(),
            keep_share: None,
            inputs: String::new(),
            learn: true,
            since_ms: None,
            from: None,
        }
    }

    pub fn score(&self, emb: &[f32]) -> f32 {
        emb.iter().zip(&self.w).map(|(a, b)| a * b).sum::<f32>() + self.b
    }

    pub fn path(library: &Path) -> PathBuf {
        library.join(crate::library::STATE_DIR).join("taste.json")
    }
    pub fn load(library: &Path) -> Option<Taste> {
        Self::load_profile(library).filter(Taste::usable)
    }
    /// The profile as it is on disk, also when it has nothing learned yet (just reset).
    pub fn load_profile(library: &Path) -> Option<Taste> {
        serde_json::from_slice(&std::fs::read(Self::path(library)).ok()?).ok()
    }
    /// Has it learned anything (a reset profile has no weights until enough new picks)?
    pub fn usable(&self) -> bool {
        self.w.len() == DIM
    }
    pub fn save(&self, library: &Path) -> Result<()> {
        Ok(std::fs::write(Self::path(library), serde_json::to_vec(self)?)?)
    }
}

/// Without enough culled days, suggestions keep this share of a day.
pub const DEFAULT_KEEP_SHARE: f32 = 0.15;
/// Days needed before the learned share replaces the default.
const SHARE_MIN_DAYS: usize = 3;

/// The share of a day you usually keep: the median of picks / shots over the days you culled
/// (some picks, not all), kept within 2–60%. None with fewer than three such days.
pub fn keep_share(days: &[(usize, usize)]) -> Option<f32> {
    let mut v: Vec<f32> = days.iter().filter(|(n, k)| *k > 0 && k < n).map(|(n, k)| *k as f32 / *n as f32).collect();
    if v.len() < SHARE_MIN_DAYS {
        return None;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    let m = if v.len() % 2 == 1 { v[v.len() / 2] } else { (v[v.len() / 2 - 1] + v[v.len() / 2]) / 2.0 };
    Some(m.clamp(0.02, 0.6))
}

/// How many of a day's `shots` to suggest: the learned share, else [`DEFAULT_KEEP_SHARE`].
pub fn keep_count(shots: usize, taste: Option<&Taste>) -> usize {
    let share = taste.and_then(|t| t.keep_share).unwrap_or(DEFAULT_KEEP_SHARE);
    // (A hair under, so 200 × 0.15 is 30, not 31 from float rounding.)
    ((shots as f32) * share - 1e-3).ceil().max(1.0) as usize
}

/// Your picks in a library: originals with an export (the export record) or a Pick flag, minus
/// Reject flags. Absolute paths.
pub fn library_picks(library: &Path) -> std::collections::HashSet<PathBuf> {
    let flags = crate::library::load_flags(library);
    let mut out: std::collections::HashSet<PathBuf> = crate::picks::exported_originals(library)
        .into_iter()
        .filter(|r| flags.get(r).map(String::as_str) != Some("reject"))
        .map(|r| library.join(r))
        .collect();
    out.extend(flags.iter().filter(|(_, f)| f.as_str() == "pick").map(|(r, _)| library.join(r)));
    out
}

/// A fingerprint of what the taste model learns from: the flags, the export record and how many
/// shots have embeddings. Changes when you flag, export, import or index.
pub fn inputs_fingerprint(library: &Path) -> String {
    let mut h = blake3::Hasher::new();
    let mut flags: Vec<(String, String)> = crate::library::load_flags(library).into_iter().collect();
    flags.sort();
    for (r, f) in flags {
        h.update(r.as_bytes());
        h.update(f.as_bytes());
    }
    let mut ex: Vec<String> = crate::picks::exported_originals(library).into_iter().collect();
    ex.sort();
    for r in ex {
        h.update(r.as_bytes());
    }
    let n = Store::open(library).map(|s| s.count()).unwrap_or(0);
    // Embeddings arrive in batches as a library indexes: retrain per 5% more, not per shot.
    let bucket = if n == 0 { 0 } else { (n as f32).log(1.05).floor() as u32 };
    h.update(&bucket.to_le_bytes());
    h.finalize().to_hex()[..16].to_string()
}

/// Per day folder of `shots` (absolute paths): (shots, picks) for [`keep_share`].
pub fn day_counts(shots: &[PathBuf], picks: &std::collections::HashSet<PathBuf>) -> Vec<(usize, usize)> {
    let mut by_day: std::collections::BTreeMap<&Path, (usize, usize)> = Default::default();
    for p in shots {
        let e = by_day.entry(p.parent().unwrap_or(Path::new(""))).or_default();
        e.0 += 1;
        e.1 += picks.contains(p) as usize;
    }
    by_day.into_values().collect()
}

/// Retrain the taste model if your picks, flags or embeddings changed since it was trained
/// (after an import, an index run, flagging). Returns the new model, or None when nothing
/// changed or there isn't enough to learn from yet (the old model, if any, stays).
pub fn retrain_if_stale(library: &Path) -> Result<Option<Taste>> {
    let old = Taste::load_profile(library);
    // stream E (E-A5): learning switched off (an imported profile) or reset (only newer flags count).
    if old.as_ref().is_some_and(|t| !t.learn) {
        return Ok(None);
    }
    let since = old.as_ref().and_then(|t| t.since_ms);
    let inputs = format!("{}{}", inputs_fingerprint(library), since.map(|s| format!("@{s}")).unwrap_or_default());
    if old.as_ref().is_some_and(|t| t.inputs == inputs) {
        return Ok(None);
    }
    let picks = super::profile::picks_since(library, since);
    let share = keep_share(&day_counts(&library_shots(library), &picks));
    match super::profile::train_since(library, &picks, since) {
        Ok((mut t, _, _)) => {
            t.keep_share = share;
            t.inputs = inputs;
            t.since_ms = since;
            t.save(library)?;
            Ok(Some(t))
        }
        // Too few picks yet: nothing to learn, try again when the inputs change.
        Err(e) if e.to_string().starts_with("need at least") => Ok(None),
        Err(e) => Err(e),
    }
}

/// One shot of a culled day: its embedding, whether you picked it, and when it was taken (ms), if known.
pub(super) type DayShot = (Vec<f32>, bool, Option<i64>);

/// The shots of a day that teach the taste model: every pick, and the non-picks that aren't a
/// sibling of a pick. Choosing one frame of a moment doesn't mean its near-identical siblings were
/// bad, so only frames from moments you skipped count as "not chosen". Siblings: within 3 s of a
/// pick (only when both have a capture time) or looking nearly the same.
pub(super) fn teaching_shots(rows: &[DayShot]) -> Vec<usize> {
    let picks: Vec<&DayShot> = rows.iter().filter(|r| r.1).collect();
    (0..rows.len())
        .filter(|&i| {
            let r = &rows[i];
            r.1 || !picks.iter().any(|p| {
                let same_moment = matches!((p.2, r.2), (Some(a), Some(b)) if (a - b).abs() <= 3000);
                same_moment || cosine(&p.0, &r.0) >= 0.92
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(i: usize) -> Vec<f32> {
        let mut v = vec![0f32; DIM];
        v[i] = 1.0;
        v
    }

    #[test]
    fn keep_share_is_learned_from_culled_days() {
        // Too few culled days: the default.
        assert_eq!(keep_share(&[(100, 10), (50, 5)]), None);
        assert_eq!(keep_count(200, None), 30);
        // Uncull'd days (no picks) and all-picked days don't count; the median does.
        let days = [(100, 5), (200, 10), (40, 0), (60, 60), (80, 8), (300, 24)];
        let s = keep_share(&days).unwrap();
        assert!((s - 0.065).abs() < 1e-4, "{s}"); // shares 0.05, 0.05, 0.10, 0.08 → median 0.065
        let t = Taste {
            w: vec![],
            b: 0.0,
            trained_on: 0,
            picks: 0,
            keep_share: Some(s),
            inputs: String::new(),
            learn: true,
            since_ms: None,
            from: None,
        };
        assert_eq!(keep_count(200, Some(&t)), 13);
        assert_eq!(keep_count(3, Some(&t)), 1);
        // Extremes are kept sensible.
        assert_eq!(keep_share(&[(100, 99), (100, 98), (100, 97)]), Some(0.6));
    }

    #[test]
    fn day_counts_group_by_folder() {
        let p = |s: &str| PathBuf::from(s);
        let shots = [p("/l/a/1.arw"), p("/l/a/2.arw"), p("/l/b/3.arw")];
        let picks: std::collections::HashSet<PathBuf> = [p("/l/a/2.arw")].into();
        assert_eq!(day_counts(&shots, &picks), vec![(2, 1), (1, 0)]);
    }

    #[test]
    fn picks_from_flags_and_exports_and_a_fingerprint_that_follows_them() {
        let d = tempfile::tempdir().unwrap();
        let lib = d.path();
        std::fs::create_dir_all(lib.join(crate::library::STATE_DIR)).unwrap();
        let before = inputs_fingerprint(lib);
        crate::picks::append_record(lib, &lib.join("../Exports/a.jpg"), &lib.join("2026/d/a.arw"), "d", None).unwrap();
        crate::picks::append_record(lib, &lib.join("../Exports/b.jpg"), &lib.join("2026/d/b.arw"), "d", None).unwrap();
        let after_export = inputs_fingerprint(lib);
        assert_ne!(before, after_export);
        let flags = r#"{"2026/d/c.arw": "pick", "2026/d/b.arw": "reject"}"#;
        std::fs::write(lib.join(crate::library::STATE_DIR).join("flags.json"), flags).unwrap();
        assert_ne!(inputs_fingerprint(lib), after_export);
        let picks = library_picks(lib);
        assert!(picks.contains(&lib.join("2026/d/a.arw")) && picks.contains(&lib.join("2026/d/c.arw")));
        assert!(!picks.contains(&lib.join("2026/d/b.arw")), "a reject flag overrides the export");
        // Nothing to learn from (no embeddings): no model, no error, and it isn't retried until the inputs change.
        assert!(retrain_if_stale(lib).unwrap().is_none());
    }

    #[test]
    fn untimed_shots_are_judged_by_look_alone() {
        let rows: Vec<DayShot> = vec![
            (unit(0), true, None),  // an untimed pick
            (unit(1), false, None), // untimed, different: a real negative
            (unit(0), false, None), // untimed, same look: a sibling
            (unit(2), true, Some(10_000)),
            (unit(3), false, Some(11_000)), // within 3 s of a timed pick: a sibling
            (unit(4), false, Some(60_000)), // timed, far, different: a negative
            (unit(5), false, Some(0)),      // timed, but the untimed pick says nothing about time
        ];
        assert_eq!(teaching_shots(&rows), vec![0, 1, 3, 5, 6]);
    }
}
