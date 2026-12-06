//! Stacks (ADR 0019): photos shown as one tile until opened. Three kinds come together here, in
//! one rule every view and the cull share:
//!
//! - **bursts and brackets**, found from shot times alone (frames of one camera, or of bodies lined
//!   up by [`crate::timeline`], at most [`BURST_GAP_MS`] apart; a bracket steps the exposure), so the
//!   grid is grouped from its first paint and an analysis arriving later never regroups it (J3-01);
//! - **your stacks**, made and undone by hand (`stacks.tsv`, a per-photo store: ADR 0020);
//! - **a tool's outputs** with the photo they were made from (`tools::outputs`).
//!
//! `stacks.tsv` lines are `photo \t stack \t top`; the stack id `-` keeps a photo out of every
//! automatic stack (you unstacked it), and `top` marks the photo that stands for your stack.

use crate::library::STATE_DIR;
use crate::relpath::RelPath;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

pub const FILE: &str = "stacks.tsv";
/// Frames at most this far apart are one burst (cameras shoot 3–30 frames a second; a 1 fps
/// sequence of single shots chains, and is undone with Unstack).
pub const BURST_GAP_MS: i64 = 1000;
/// The stack id that keeps a photo out of automatic stacks.
pub const NONE: &str = "-";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "lowercase")]
#[serde(rename = "StackKindName")]
pub enum Kind {
    /// Frames of one moment (found from shot times).
    Burst,
    /// Exposure-stepped frames: no best frame, no "softer than the rest" (J3-04).
    Bracket,
    /// A set the camera shot to be merged, exposure stepped (the A7 V's Shooting for HDR): one photo,
    /// the frames merged for range (`merge`).
    Hdr,
    /// A set the camera shot to be merged at one exposure (the A7 V's NR Shooting): one photo, the
    /// frames merged for less noise (`merge`).
    Nr,
    /// Your own stack.
    Manual,
    /// A photo and what tools made from it.
    Tool,
}

impl Kind {
    /// Does the cull choose a best frame and compare sharpness inside it?
    pub fn ranked(self) -> bool {
        matches!(self, Kind::Burst | Kind::Manual)
    }

    /// Is it one photo merged from its frames (shown and edited as one)?
    pub fn merged(self) -> bool {
        matches!(self, Kind::Hdr | Kind::Nr)
    }
}

/// A shot's place in its stack, on [`crate::browse::Shot`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct StackRef {
    pub id: String,
    pub kind: Kind,
    /// Stands for the stack before any analysis or pick (your stack's top, a tool's original, a
    /// burst's first frame).
    pub top: bool,
    /// How many shots are in it, and this one's place (0-based, in the order shown).
    pub size: u32,
    pub index: u32,
}

pub fn path(lib: &Path) -> PathBuf {
    lib.join(STATE_DIR).join(FILE)
}

/// Every line: photo → (stack id, top).
pub fn load(lib: &Path) -> BTreeMap<String, (String, bool)> {
    let mut m = BTreeMap::new();
    for line in std::fs::read_to_string(path(lib)).unwrap_or_default().lines() {
        if line.starts_with('#') {
            continue;
        }
        let c: Vec<&str> = line.split('\t').collect();
        if c.len() >= 2 && !c[0].is_empty() && !c[1].is_empty() {
            m.insert(c[0].to_string(), (c[1].to_string(), c.get(2).is_some_and(|t| *t == "1")));
        }
    }
    m
}

pub fn save(lib: &Path, m: &BTreeMap<String, (String, bool)>) -> Result<()> {
    let mut s = String::from("# photo\tstack\ttop\n");
    for (p, (id, top)) in m {
        s.push_str(&format!("{p}\t{id}\t{}\n", if *top { 1 } else { 0 }));
    }
    std::fs::create_dir_all(lib.join(STATE_DIR))?;
    crate::photo_state::save(&path(lib), s.as_bytes())
}

fn rels(lib: &Path, photos: &[PathBuf]) -> Result<Vec<String>> {
    photos
        .iter()
        .map(|p| RelPath::from_abs(lib, p).map(String::from).ok_or_else(|| anyhow::anyhow!("{} isn't in the library", p.display())))
        .collect()
}

/// Stack `photos` by hand, `top` standing for them (default: the first). They leave any stack they
/// were in. Returns the new stack's id.
pub fn stack(lib: &Path, photos: &[PathBuf], top: Option<&Path>) -> Result<String> {
    anyhow::ensure!(photos.len() >= 2, "A stack needs two photos or more.");
    let members = rels(lib, photos)?;
    let top = match top {
        Some(t) => rels(lib, &[t.to_path_buf()])?.remove(0),
        None => members[0].clone(),
    };
    let mut m = load(lib);
    let id = format!(
        "s{:x}{:04x}",
        chrono::Utc::now().timestamp_millis(),
        members.iter().flat_map(|r| r.bytes()).fold(0u16, |a, b| a.rotate_left(3) ^ b as u16)
    );
    for r in &members {
        m.insert(r.clone(), (id.clone(), *r == top));
    }
    save(lib, &m)?;
    Ok(id)
}

/// Take `photos` out of their stacks (yours, a burst, a tool's): each is shown on its own and kept
/// out of automatic stacks until stacked again.
pub fn unstack(lib: &Path, photos: &[PathBuf]) -> Result<()> {
    let mut m = load(lib);
    for r in rels(lib, photos)? {
        m.insert(r, (NONE.to_string(), false));
    }
    save(lib, &m)
}

/// How far apart in light two frames of one bracket are at least (stops): auto exposure drifts a
/// third of a stop or so inside a burst, a bracket steps 1 to 3.
pub const BRACKET_STEP: f64 = 1.5;

/// A run of frames (each its exposure compensation and the light it took in) is a bracket when the
/// compensation steps, or when the light does by [`BRACKET_STEP`] with the compensation held (a
/// camera's HDR mode stepping shutter and ISO, as the A7 V's Shooting for HDR).
pub fn is_bracket(frames: impl Iterator<Item = (Option<f64>, Option<f64>)>) -> bool {
    let (mut evs, mut lo, mut hi) = (std::collections::BTreeSet::new(), f64::INFINITY, f64::NEG_INFINITY);
    for (ev, light) in frames {
        if let Some(e) = ev {
            evs.insert((e * 10.0).round() as i64);
        }
        if let Some(l) = light {
            (lo, hi) = (lo.min(l), hi.max(l));
        }
    }
    evs.len() > 1 || hi - lo >= BRACKET_STEP
}

/// What a shot's stack is worked out from.
#[derive(Debug, Clone)]
pub struct Moment {
    /// Library-relative path of the shot's main file (its `thumb`).
    pub rel: Option<String>,
    /// Its time on the library's timeline (ms; [`crate::timeline::corrected`]).
    pub ms: i64,
    pub ev: Option<f64>,
    /// The light it took in, in stops ([`crate::media::Meta::exposure`]).
    pub light: Option<f64>,
    /// One frame of a set the camera shot to be merged ([`crate::media::Meta::multi_frame`]).
    pub multi_frame: bool,
    /// Its place in the set ([`crate::media::Meta::sequence`]).
    pub sequence: Option<u16>,
    pub body: Option<String>,
    /// The shot's other files (a RAW's JPEG twin): a tool run on the JPEG names it as the original.
    pub others: Vec<String>,
}

impl Moment {
    /// `item`: the shot's main file; `files`: all of them.
    pub fn of(lib: Option<&Path>, item: &crate::media::Item, files: &[&crate::media::Item], o: &crate::timeline::Offsets) -> Moment {
        let rel = |p: &Path| lib.and_then(|l| RelPath::from_abs(l, p)).map(String::from);
        Moment {
            rel: rel(&item.path),
            ms: crate::timeline::corrected(item, o),
            ev: item.exposure_bias,
            light: item.exposure,
            multi_frame: item.multi_frame,
            sequence: item.sequence,
            body: item.body.clone(),
            others: files.iter().filter(|f| f.path != item.path).filter_map(|f| rel(&f.path)).collect(),
        }
    }
}

/// The stacks of a list of shots (`moments`, one per shot): an order to show them in (each stack's
/// members together, at the place of its top or first member) and each shot's [`StackRef`].
/// `manual` is [`load`]'s map; `made_from` maps a tool output to the photo it came from (relative
/// paths); `across_bodies`: bodies have been lined up, so one moment from several bodies is one burst.
pub fn assign(
    moments: &[Moment],
    manual: &BTreeMap<String, (String, bool)>,
    made_from: &HashMap<String, String>,
    across_bodies: bool,
) -> (Vec<usize>, Vec<Option<StackRef>>) {
    let n = moments.len();
    let by_rel: HashMap<&str, usize> =
        moments.iter().enumerate().flat_map(|(i, m)| m.rel.iter().chain(m.others.iter()).map(move |r| (r.as_str(), i))).collect();
    let line = |i: usize| moments[i].rel.as_ref().and_then(|r| manual.get(r));
    // group key per shot, its kind, and its top
    let mut group: Vec<Option<String>> = vec![None; n];
    let mut kinds: HashMap<String, Kind> = HashMap::new();
    let mut tops: HashMap<String, usize> = HashMap::new();
    for (i, g) in group.iter_mut().enumerate() {
        if let Some((id, top)) = line(i).filter(|(id, _)| id != NONE) {
            *g = Some(id.clone());
            kinds.insert(id.clone(), Kind::Manual);
            if *top {
                tops.insert(id.clone(), i);
            }
        }
    }
    // A tool's output joins its original's stack (unless you unstacked it or stacked it yourself).
    let mut outputs: Vec<(usize, usize)> = vec![]; // (output, original)
    for i in 0..n {
        if group[i].is_some() || line(i).is_some() {
            continue;
        }
        let Some(orig) = moments[i].rel.as_ref().and_then(|r| made_from.get(r)).and_then(|o| by_rel.get(o.as_str()).copied()) else {
            continue;
        };
        outputs.push((i, orig));
    }
    let is_output: Vec<bool> = {
        let mut v = vec![false; n];
        for (o, _) in &outputs {
            v[*o] = true;
        }
        v
    };
    // Bursts: what's left, by time (per body unless bodies are lined up).
    let mut free: Vec<usize> = (0..n).filter(|&i| group[i].is_none() && line(i).is_none() && !is_output[i]).collect();
    free.sort_by_key(|&i| (if across_bodies { None } else { moments[i].body.clone() }, moments[i].ms, i));
    let mut runs: Vec<Vec<usize>> = vec![];
    for &i in &free {
        let joins = runs.last().and_then(|r| r.last()).is_some_and(|&j| {
            (across_bodies || moments[j].body == moments[i].body)
                && (moments[i].ms - moments[j].ms).abs() <= BURST_GAP_MS
                // A set shot to be merged is its own stack, never part of a burst around it.
                && moments[j].multi_frame == moments[i].multi_frame
                // Two sets shot within a second: the next starts again at 1.
                && !(moments[i].multi_frame && moments[i].sequence.zip(moments[j].sequence).is_some_and(|(a, b)| a <= b))
        });
        if joins {
            if let Some(r) = runs.last_mut() {
                r.push(i);
            }
        } else {
            runs.push(vec![i]);
        }
    }
    for r in runs.into_iter().filter(|r| r.len() > 1) {
        let id = format!("auto:{}", moments[r[0]].rel.clone().unwrap_or_else(|| r[0].to_string()));
        let bracket = is_bracket(r.iter().map(|&i| (moments[i].ev, moments[i].light)));
        let kind = match (moments[r[0]].multi_frame, bracket) {
            (true, true) => Kind::Hdr,
            (true, false) => Kind::Nr,
            (false, true) => Kind::Bracket,
            (false, false) => Kind::Burst,
        };
        kinds.insert(id.clone(), kind);
        tops.insert(id.clone(), r[0]);
        for i in r {
            group[i] = Some(id.clone());
        }
    }
    // Outputs last: into the original's stack, or a tool stack around the original.
    for &(o, orig) in &outputs {
        let id = match &group[orig] {
            Some(id) => id.clone(),
            None => {
                let id = format!("tool:{}", moments[orig].rel.clone().unwrap_or_default());
                group[orig] = Some(id.clone());
                kinds.insert(id.clone(), Kind::Tool);
                tops.insert(id.clone(), orig);
                id
            }
        };
        group[o] = Some(id);
    }
    // Order: by time; a stack sits where its top (yours, a tool's original) or first member is,
    // its members by time with each output right after its original.
    let mut members: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, g) in group.iter().enumerate() {
        if let Some(g) = g {
            members.entry(g.clone()).or_default().push(i);
        }
    }
    let original_of: HashMap<usize, usize> = outputs.iter().copied().collect();
    let sort_key = |i: usize| match original_of.get(&i) {
        Some(&o) => (moments[o].ms, o, 1, moments[i].ms),
        None => (moments[i].ms, i, 0, 0),
    };
    for v in members.values_mut() {
        v.sort_by_key(|&i| sort_key(i));
    }
    let anchor = |g: &str, v: &[usize]| match kinds.get(g) {
        Some(Kind::Manual) => tops.get(g).copied().unwrap_or(v[0]),
        _ => v[0],
    };
    let mut slots: Vec<(i64, usize, Vec<usize>)> = vec![];
    for i in 0..n {
        match &group[i] {
            None => slots.push((moments[i].ms, i, vec![i])),
            Some(g) => {
                let v = &members[g];
                if v.len() < 2 {
                    slots.push((moments[i].ms, i, vec![i]));
                } else if anchor(g, v) == i {
                    slots.push((moments[i].ms, i, v.clone()));
                }
            }
        }
    }
    slots.sort_by_key(|(ms, i, _)| (*ms, *i));
    let order: Vec<usize> = slots.into_iter().flat_map(|(_, _, v)| v).collect();
    let mut refs: Vec<Option<StackRef>> = vec![None; n];
    for (g, v) in &members {
        if v.len() < 2 {
            continue;
        }
        let kind = kinds.get(g).copied().unwrap_or(Kind::Burst);
        let top = tops.get(g).copied().unwrap_or(v[0]);
        for (k, &i) in v.iter().enumerate() {
            refs[i] = Some(StackRef { id: g.clone(), kind, top: i == top, size: v.len() as u32, index: k as u32 });
        }
    }
    (order, refs)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(rel: &str, ms: i64) -> Moment {
        Moment {
            rel: Some(rel.into()),
            ms,
            ev: None,
            light: None,
            multi_frame: false,
            sequence: None,
            body: Some("A".into()),
            others: vec![],
        }
    }

    fn kinds(refs: &[Option<StackRef>]) -> Vec<Option<(Kind, u32)>> {
        refs.iter().map(|r| r.as_ref().map(|r| (r.kind, r.size))).collect()
    }

    #[test]
    fn bursts_come_from_shot_times_alone() {
        let ms = [m("a", 0), m("b", 300), m("c", 900), m("d", 5000), m("e", 5600), m("f", 9000)];
        let (order, refs) = assign(&ms, &BTreeMap::new(), &HashMap::new(), false);
        assert_eq!(order, [0, 1, 2, 3, 4, 5]);
        assert_eq!(
            kinds(&refs),
            [Some((Kind::Burst, 3)), Some((Kind::Burst, 3)), Some((Kind::Burst, 3)), Some((Kind::Burst, 2)), Some((Kind::Burst, 2)), None]
        );
        assert!(refs[0].as_ref().unwrap().top && !refs[1].as_ref().unwrap().top);
        // Two bodies at the same moment stay apart until their clocks are lined up.
        let mut two = vec![m("a", 0), m("b", 200)];
        two[1].body = Some("B".into());
        assert_eq!(kinds(&assign(&two, &BTreeMap::new(), &HashMap::new(), false).1), [None, None]);
        assert_eq!(kinds(&assign(&two, &BTreeMap::new(), &HashMap::new(), true).1), [Some((Kind::Burst, 2)), Some((Kind::Burst, 2))]);
    }

    #[test]
    fn a_bracket_steps_the_exposure() {
        let mut ms = vec![m("a", 0), m("b", 200), m("c", 400)];
        for (x, ev) in ms.iter_mut().zip([0.0, -2.0, 2.0]) {
            x.ev = Some(ev);
        }
        assert_eq!(kinds(&assign(&ms, &BTreeMap::new(), &HashMap::new(), false).1), [Some((Kind::Bracket, 3)); 3]);
        assert!(!Kind::Bracket.ranked() && !Kind::Tool.ranked() && Kind::Burst.ranked());
        // The A7 V's Shooting for HDR: compensation 0 throughout, shutter and ISO stepped (DSC01664–67:
        // ISO 500 1/125, ISO 2000 1/125, 1/30, 1/125 at f/1.8, 33 ms apart).
        let mut hdr: Vec<Moment> = (0..4).map(|k| m(&format!("h{k}"), k * 33)).collect();
        for (x, light) in hdr.iter_mut().zip([(500.0, 1.0 / 125.0), (2000.0, 1.0 / 125.0), (2000.0, 1.0 / 30.0), (2000.0, 1.0 / 125.0)]) {
            x.ev = Some(0.0);
            x.light = Some((light.1 * light.0 / 100.0 / (1.8f64 * 1.8)).log2());
        }
        assert_eq!(kinds(&assign(&hdr, &BTreeMap::new(), &HashMap::new(), false).1), [Some((Kind::Bracket, 4)); 4]);
        // Auto exposure drifting a third of a stop in a burst stays a burst.
        let mut drift = vec![m("a", 0), m("b", 100), m("c", 200)];
        for (x, l) in drift.iter_mut().zip([0.0, 0.33, 0.67]) {
            x.ev = Some(0.0);
            x.light = Some(l);
        }
        assert_eq!(kinds(&assign(&drift, &BTreeMap::new(), &HashMap::new(), false).1), [Some((Kind::Burst, 3)); 3]);
        // Marked by the camera as a set to merge: HDR when the light steps, NR when it doesn't; a
        // shot just after is not part of it.
        for x in hdr.iter_mut().chain(drift.iter_mut()) {
            x.multi_frame = true;
        }
        assert_eq!(kinds(&assign(&hdr, &BTreeMap::new(), &HashMap::new(), false).1), [Some((Kind::Hdr, 4)); 4]);
        drift.push(m("after", 400));
        assert_eq!(
            kinds(&assign(&drift, &BTreeMap::new(), &HashMap::new(), false).1),
            [Some((Kind::Nr, 3)), Some((Kind::Nr, 3)), Some((Kind::Nr, 3)), None]
        );
        // Two four-frame sets within a second: each its own stack, parted where the count starts again.
        let mut two: Vec<Moment> = (0..8).map(|i| m(&format!("s{i}"), i as i64 * 33)).collect();
        for (i, x) in two.iter_mut().enumerate() {
            x.multi_frame = true;
            x.sequence = Some(i as u16 % 4 + 1);
            x.ev = Some(0.0);
            x.light = Some(0.0);
        }
        assert_eq!(kinds(&assign(&two, &BTreeMap::new(), &HashMap::new(), false).1), [Some((Kind::Nr, 4)); 8]);
        let refs = assign(&two, &BTreeMap::new(), &HashMap::new(), false).1;
        assert_ne!(refs[0].as_ref().unwrap().id, refs[4].as_ref().unwrap().id, "two stacks");
    }

    #[test]
    fn your_stacks_and_unstacks_win_over_automatic_ones() {
        let ms = [m("a", 0), m("b", 300), m("c", 600), m("x", 60_000), m("y", 120_000)];
        let mut manual = BTreeMap::new();
        // b taken out of the burst; x and y stacked by hand with y on top.
        manual.insert("b".to_string(), (NONE.to_string(), false));
        manual.insert("x".to_string(), ("s1".to_string(), false));
        manual.insert("y".to_string(), ("s1".to_string(), true));
        let (order, refs) = assign(&ms, &manual, &HashMap::new(), false);
        assert_eq!(refs[1], None, "unstacked");
        assert_eq!(kinds(&refs), [Some((Kind::Burst, 2)), None, Some((Kind::Burst, 2)), Some((Kind::Manual, 2)), Some((Kind::Manual, 2))]);
        assert!(refs[4].as_ref().unwrap().top, "your top stands for your stack");
        // Your stack sits where its top is; the burst where its first frame is.
        assert_eq!(order, [0, 2, 1, 3, 4]);
    }

    #[test]
    fn a_tools_output_is_stacked_with_its_original() {
        // o1 came from b (in a burst); o2 from z (alone). Outputs carry their original's shot time.
        let ms = [m("a", 0), m("b", 300), m("o1", 300), m("z", 50_000), m("o2", 50_000), m("w", 70_000)];
        let made: HashMap<String, String> = [("o1", "b"), ("o2", "z")].iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        let (order, refs) = assign(&ms, &BTreeMap::new(), &made, false);
        assert_eq!(order, [0, 1, 2, 3, 4, 5], "each output right after its original");
        assert_eq!(
            kinds(&refs),
            [Some((Kind::Burst, 3)), Some((Kind::Burst, 3)), Some((Kind::Burst, 3)), Some((Kind::Tool, 2)), Some((Kind::Tool, 2)), None]
        );
        assert!(refs[3].as_ref().unwrap().top, "the original stands for its tool stack");
        // A tool run on a RAW+JPEG shot names the JPEG as the original.
        let mut twin = ms.to_vec();
        twin[3].others = vec!["z.jpg".into()];
        let made_jpg: HashMap<String, String> = [("o2".to_string(), "z.jpg".to_string())].into_iter().collect();
        assert_eq!(kinds(&assign(&twin, &BTreeMap::new(), &made_jpg, false).1)[4], Some((Kind::Tool, 2)));
        // Unstacked output: on its own.
        let mut manual = BTreeMap::new();
        manual.insert("o2".to_string(), (NONE.to_string(), false));
        assert_eq!(assign(&ms, &manual, &made, false).1[4], None);
    }
}
