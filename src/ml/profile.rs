//! Your culling profile (E-A5): the taste model learned from your picks (Lightroom's picks read back
//! from sidecars count once they're in Siftshot's flags), kept in one file you can see
//! (`<library>/.siftshot/taste.json`), reset, export to another machine and import from a second
//! shooter. No account: the file is the profile.

use super::*;
use std::collections::HashSet;

/// What the profile is, as Settings and the CLI show it.
#[derive(Debug, Clone, PartialEq, Serialize, specta::Type, schemars::JsonSchema)]
pub struct ProfileInfo {
    /// The file.
    pub path: String,
    /// It has learned something (enough picks): suggestions follow it.
    pub learned: bool,
    /// Picks and shots it learned from.
    pub picks: u32,
    pub trained_on: u32,
    /// The share of a day it keeps (None: the default 15%).
    pub keep_share: Option<f32>,
    /// Learns from this library's picks (off for an imported profile, until switched on).
    pub learning: bool,
    /// Learns only from flags set since (unix ms, f64 on the wire): after a reset.
    pub since_ms: Option<f64>,
    pub from: Option<String>,
}

pub fn info(library: &Path) -> ProfileInfo {
    let t = Taste::load_profile(library);
    ProfileInfo {
        path: Taste::path(library).display().to_string(),
        learned: t.as_ref().is_some_and(Taste::usable),
        picks: t.as_ref().map(|t| t.picks as u32).unwrap_or(0),
        trained_on: t.as_ref().map(|t| t.trained_on as u32).unwrap_or(0),
        keep_share: t.as_ref().and_then(|t| t.keep_share),
        learning: t.as_ref().is_none_or(|t| t.learn),
        since_ms: t.as_ref().and_then(|t| t.since_ms).map(|s| s as f64),
        from: t.and_then(|t| t.from),
    }
}

fn empty(since: Option<i64>, learn: bool, from: Option<String>) -> Taste {
    Taste { w: vec![], b: 0.0, trained_on: 0, picks: 0, keep_share: None, inputs: String::new(), learn, since_ms: since, from }
}

/// Forget everything learned: from now on it learns only from flags you set after this.
pub fn reset(library: &Path) -> Result<()> {
    empty(Some(crate::records::now_ms()), true, None).save(library)
}

/// Copy the profile to `dest` (another machine, a second shooter).
pub fn export(library: &Path, dest: &Path) -> Result<()> {
    let t = exportable(library)?;
    std::fs::write(dest, serde_json::to_vec_pretty(&t)?)?;
    Ok(())
}

/// The profile [`export`] would write (an error when there's none yet).
pub fn exportable(library: &Path) -> Result<Taste> {
    Taste::load_profile(library).filter(Taste::usable).context("No profile to export yet: it needs about 20 picks first.")
}

/// Use the profile in `src` here. It stays as it is (learning off) until you switch learning on.
pub fn import(library: &Path, src: &Path) -> Result<ProfileInfo> {
    let mut t = read(src)?;
    t.learn = false;
    t.inputs = String::new();
    t.since_ms = None;
    t.from = Some(format!("imported from {}", src.file_name().unwrap_or_default().to_string_lossy()));
    t.save(library)?;
    Ok(info(library))
}

/// The learned profile in `src` (what [`import`] would use; an error when it isn't one).
pub fn read(src: &Path) -> Result<Taste> {
    let t: Taste = serde_json::from_slice(&std::fs::read(src).with_context(|| format!("can't read {}", src.display()))?)
        .with_context(|| format!("{} isn't a culling profile", src.display()))?;
    anyhow::ensure!(t.usable(), "{} has no learned profile in it", src.display());
    Ok(t)
}

/// Learn from this library's picks again (on), or keep the profile as it is (off).
pub fn set_learning(library: &Path, on: bool) -> Result<()> {
    let mut t = Taste::load_profile(library).unwrap_or_else(|| empty(None, true, None));
    t.learn = on;
    if on {
        t.inputs = String::new(); // retrain at the next chance
    }
    t.save(library)
}

/// Flags changed at or after `since` (all flags without it).
fn flags_since(library: &Path, since: Option<i64>) -> std::collections::HashMap<String, String> {
    let flags = crate::library::load_flags(library);
    let Some(since) = since else { return flags };
    let changed = crate::records::changed(library);
    flags.into_iter().filter(|(r, _)| changed.get(r).and_then(|k| k.get("flags.json")).is_some_and(|t| *t >= since)).collect()
}

/// Your picks to learn from: [`library_picks`], or after a reset only the photos you flagged since.
pub fn picks_since(library: &Path, since: Option<i64>) -> HashSet<PathBuf> {
    match since {
        None => library_picks(library),
        Some(_) => flags_since(library, since).into_iter().filter(|(_, f)| f == "pick").map(|(r, _)| library.join(r)).collect(),
    }
}

/// [`train_taste`] from the flags set since `since`.
pub fn train_since(library: &Path, picks: &HashSet<PathBuf>, since: Option<i64>) -> Result<(Taste, f32, f32)> {
    train_taste_with(library, picks, flags_since(library, since))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A library with `days` culled days of 10 shots each (3 picks, 1 reject), each with its own
    /// embedding; flags set at `at` ms.
    fn culled(root: &Path, from_day: usize, days: usize, at: i64) {
        let store = Store::open(root).unwrap();
        for d in from_day..from_day + days {
            let dir = root.join(format!("2026/2026-10-{:02}", d + 1));
            std::fs::create_dir_all(&dir).unwrap();
            for k in 0..10 {
                let p = dir.join(format!("DSC{d:02}{k:02}.JPG"));
                std::fs::write(&p, crate::testkit::jpeg_bytes("2026:10:01 10:00:00", format!("{d}-{k}").as_bytes())).unwrap();
                let mut v = vec![0f32; DIM];
                // Picks lean one way, the rest another: learnable, and no two alike.
                v[(d * 10 + k) % (DIM - 2) + 2] = 1.0;
                v[if k < 3 { 0 } else { 1 }] = 1.0;
                let n = (v.iter().map(|x| x * x).sum::<f32>()).sqrt();
                store.put(&p, &v.iter().map(|x| x / n).collect::<Vec<_>>()).unwrap();
                let rel = crate::relpath::RelPath::from_abs(root, &p).unwrap();
                if k < 3 || k == 9 {
                    crate::library::set_flag(&p, Some(if k < 3 { "pick" } else { "reject" })).unwrap();
                    crate::records::touch_at_for_tests(root, rel.as_str(), "flags.json", at).unwrap();
                }
            }
        }
    }

    #[test]
    fn reset_forgets_and_learns_again_only_from_new_picks() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        crate::library::library_id(root).unwrap();
        culled(root, 0, 8, 1_000); // 24 picks, long ago
        assert!(retrain_if_stale(root).unwrap().is_some());
        let i = info(root);
        assert!(i.learned && i.learning && i.picks >= 20, "{i:?}");
        assert!(i.path.ends_with("taste.json"), "a file you can see: {}", i.path);
        reset(root).unwrap();
        assert!(!info(root).learned && Taste::load(root).is_none(), "nothing learned after a reset");
        assert!(retrain_if_stale(root).unwrap().is_none(), "the old picks don't count any more");
        culled(root, 10, 8, crate::records::now_ms() + 1); // 24 new picks
        let t = retrain_if_stale(root).unwrap().expect("learns from the new picks");
        assert_eq!(t.picks, 24);
        assert!(t.since_ms.is_some());
    }

    #[test]
    fn a_profile_moves_to_another_machine_and_stays_as_it_is_there() {
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        crate::library::library_id(a.path()).unwrap();
        crate::library::library_id(b.path()).unwrap();
        assert!(export(a.path(), &a.path().join("x.json")).is_err(), "nothing learned yet");
        culled(a.path(), 0, 8, 1_000);
        retrain_if_stale(a.path()).unwrap();
        let file = a.path().join("anna.siftshot-profile");
        export(a.path(), &file).unwrap();
        let i = import(b.path(), &file).unwrap();
        assert!(i.learned && !i.learning);
        assert_eq!(i.from.as_deref(), Some("imported from anna.siftshot-profile"));
        let w = Taste::load(a.path()).unwrap().w;
        assert_eq!(Taste::load(b.path()).unwrap().w, w, "the same profile");
        // The second machine's own picks don't change it until learning is switched on.
        culled(b.path(), 0, 8, 1_000);
        assert!(retrain_if_stale(b.path()).unwrap().is_none());
        set_learning(b.path(), true).unwrap();
        assert!(retrain_if_stale(b.path()).unwrap().is_some());
    }
}
